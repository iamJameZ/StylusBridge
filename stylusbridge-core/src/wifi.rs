//! Rust-owned Wi-Fi transport: discovery probe, handshake v2, streaming and
//! keep-alive/link-timeout handling matching `WifiClient` in wificlient.cpp.

use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_ulong, c_void, CStr, CString};
use std::io::{Read, Write};
use std::mem::size_of;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::os::unix::io::{AsRawFd, FromRawFd, RawFd};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::crypto::{pc_proof, tablet_proof, MAC_SIZE, NONCE_SIZE, VERSION};
use crate::wire::PacketDecoder;

const MAGIC: &[u8; 4] = b"INKB";
const PROBE_SIZE: usize = 14;
const TOKEN_SIZE: usize = 8;
const HELLO_SIZE: usize = 4 + 1 + NONCE_SIZE;
const RESULT_SIZE: usize = 1 + MAC_SIZE;

const NOT_FOUND_MS: u64 = 6000;
const RETRY_MS: u64 = 1000;
const DEADLINE_MS: u64 = 4000;
const KEEPALIVE_MS: u64 = 1000;
const DRAWING_MS: u64 = 1500;
const PATTERN_MS: u64 = 3 * 60 * 1000;

pub const WIFI_EVENT_STATUS: c_int = 0;
pub const WIFI_EVENT_CONNECTED: c_int = 1;
pub const WIFI_EVENT_DISCONNECTED: c_int = 2;
pub const WIFI_EVENT_NOT_FOUND: c_int = 3;
pub const WIFI_EVENT_PASSWORD_REJECTED: c_int = 4;
pub const WIFI_EVENT_LOSES_TABLET: c_int = 5;

pub type WifiEventCb = unsafe extern "C" fn(*mut c_void, c_int, *const c_char);
pub type WifiDataCb = unsafe extern "C" fn(*mut c_void, *const u8, usize);
pub type WifiAddressesCb = unsafe extern "C" fn(*mut c_void, c_int, *mut u32, usize) -> usize;

#[derive(Clone, Copy)]
pub struct WifiCallbacks {
    pub ctx: *mut c_void,
    pub event: Option<WifiEventCb>,
    pub data: Option<WifiDataCb>,
    pub addresses: Option<WifiAddressesCb>,
}

unsafe impl Send for WifiCallbacks {}
unsafe impl Sync for WifiCallbacks {}

pub struct WifiStartConfig {
    pub port: u16,
    pub password: String,
    pub known: Option<Ipv4Addr>,
    pub link_timeout: Duration,
    pub raw_data_path: bool,
}

struct Running {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
}

pub struct WifiRunner {
    callbacks: WifiCallbacks,
    running: Mutex<Option<Running>>,
}

impl WifiRunner {
    pub fn new(callbacks: WifiCallbacks) -> Self {
        Self {
            callbacks,
            running: Mutex::new(None),
        }
    }

    pub fn start(&self, config: WifiStartConfig) {
        self.stop();
        let stop = Arc::new(AtomicBool::new(false));
        let callbacks = self.callbacks;
        let stop_thread = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name("stylusbridge-wifi".into())
            .spawn(move || worker(config, stop_thread, callbacks))
            .expect("spawn wifi transport");
        *self.running.lock().unwrap_or_else(|e| e.into_inner()) = Some(Running { stop, thread });
    }

    pub fn stop(&self) {
        let running = self
            .running
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(running) = running {
            running.stop.store(true, Ordering::Release);
            let _ = running.thread.join();
        }
    }
}

impl Drop for WifiRunner {
    fn drop(&mut self) {
        self.stop();
    }
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        if file.read_exact(&mut out).is_ok() {
            return out;
        }
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let mut x = now ^ (std::process::id() as u64) | 1;
    for b in out.iter_mut() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = x as u8;
    }
    out
}

fn is_direct_address(address: Ipv4Addr) -> bool {
    let octets = address.octets();
    octets[0] == 192 && octets[1] == 168 && octets[2] == 49
}

#[cfg(unix)]
mod sys {
    use super::{c_int, c_ulong, c_void, RawFd};

    pub const AF_INET: c_int = 2;
    pub const SOCK_STREAM: c_int = 1;
    pub const SOL_SOCKET: c_int = 1;
    pub const SO_ERROR: c_int = 4;
    pub const IPPROTO_TCP: c_int = 6;
    pub const TCP_NODELAY: c_int = 1;
    pub const F_GETFL: c_int = 3;
    pub const F_SETFL: c_int = 4;
    pub const O_NONBLOCK: c_int = 0x800;
    pub const EINTR: c_int = 4;
    pub const EINPROGRESS: c_int = 115;
    pub const POLLIN: i16 = 0x001;
    pub const POLLOUT: i16 = 0x004;
    pub const POLLERR: i16 = 0x008;
    pub const POLLHUP: i16 = 0x010;
    pub const POLLNVAL: i16 = 0x020;

    #[repr(C)]
    pub struct PollFd {
        pub fd: c_int,
        pub events: i16,
        pub revents: i16,
    }

    #[repr(C)]
    pub struct SockAddrIn {
        pub sin_family: u16,
        pub sin_port: u16,
        pub sin_addr: u32,
        pub sin_zero: [u8; 8],
    }

    extern "C" {
        pub fn socket(domain: c_int, ty: c_int, protocol: c_int) -> c_int;
        pub fn connect(fd: RawFd, addr: *const c_void, len: u32) -> c_int;
        pub fn close(fd: RawFd) -> c_int;
        pub fn poll(fds: *mut PollFd, nfds: c_ulong, timeout: c_int) -> c_int;
        pub fn fcntl(fd: c_int, cmd: c_int, ...) -> c_int;
        pub fn getsockopt(
            fd: RawFd,
            level: c_int,
            name: c_int,
            value: *mut c_void,
            len: *mut u32,
        ) -> c_int;
        pub fn setsockopt(
            fd: RawFd,
            level: c_int,
            name: c_int,
            value: *const c_void,
            len: u32,
        ) -> c_int;
        pub fn __errno_location() -> *mut c_int;
    }
}

#[cfg(unix)]
fn errno() -> c_int {
    unsafe { *sys::__errno_location() }
}

#[cfg(unix)]
fn poll_one(fd: RawFd, events: i16, timeout_ms: c_int, stop: &AtomicBool) -> bool {
    let mut pfd = sys::PollFd {
        fd,
        events,
        revents: 0,
    };
    loop {
        if stop.load(Ordering::Acquire) {
            return false;
        }
        let rc = unsafe { sys::poll(&mut pfd, 1, timeout_ms) };
        if rc > 0 {
            return pfd.revents & (events | sys::POLLERR | sys::POLLHUP | sys::POLLNVAL) != 0;
        }
        if rc < 0 && errno() == sys::EINTR {
            continue;
        }
        return false;
    }
}

enum ConnectAttempt {
    Connected(TcpStream),
    Pending(RawFd),
}

fn start_connect(ip: Ipv4Addr, port: u16) -> Result<ConnectAttempt, ()> {
    let fd = unsafe { sys::socket(sys::AF_INET, sys::SOCK_STREAM, 0) };
    if fd < 0 {
        return Err(());
    }
    let flags = unsafe { sys::fcntl(fd, sys::F_GETFL, 0) };
    if flags >= 0 {
        unsafe { sys::fcntl(fd, sys::F_SETFL, flags | sys::O_NONBLOCK) };
    }
    let addr = sys::SockAddrIn {
        sin_family: sys::AF_INET as u16,
        sin_port: port.to_be(),
        sin_addr: u32::from(ip).to_be(),
        sin_zero: [0; 8],
    };
    let rc = unsafe {
        sys::connect(
            fd,
            &addr as *const sys::SockAddrIn as *const c_void,
            size_of::<sys::SockAddrIn>() as u32,
        )
    };
    if rc == 0 {
        set_nodelay(fd);
        return Ok(ConnectAttempt::Connected(unsafe {
            TcpStream::from_raw_fd(fd)
        }));
    }
    if errno() == sys::EINPROGRESS {
        Ok(ConnectAttempt::Pending(fd))
    } else {
        unsafe { sys::close(fd) };
        Err(())
    }
}

fn finish_connect(fd: RawFd) -> Result<TcpStream, ()> {
    let mut error: c_int = 0;
    let mut len = size_of::<c_int>() as u32;
    let rc = unsafe {
        sys::getsockopt(
            fd,
            sys::SOL_SOCKET,
            sys::SO_ERROR,
            &mut error as *mut c_int as *mut c_void,
            &mut len,
        )
    };
    if rc != 0 || error != 0 {
        unsafe { sys::close(fd) };
        return Err(());
    }
    set_nodelay(fd);
    Ok(unsafe { TcpStream::from_raw_fd(fd) })
}

fn set_nodelay(fd: RawFd) {
    let one: c_int = 1;
    unsafe {
        sys::setsockopt(
            fd,
            sys::IPPROTO_TCP,
            sys::TCP_NODELAY,
            &one as *const c_int as *const c_void,
            size_of::<c_int>() as u32,
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    Waiting,
    Connecting,
    AwaitHello,
    AwaitResult,
    Streaming,
}

struct WifiState {
    config: WifiStartConfig,
    callbacks: WifiCallbacks,
    stop: Arc<AtomicBool>,
    state: State,
    buffer: Vec<u8>,
    tablet_nonce: [u8; NONCE_SIZE],
    pc_nonce: [u8; NONCE_SIZE],
    probe_token: [u8; TOKEN_SIZE],
    known: Option<Ipv4Addr>,
    known_tried: bool,
    target: Option<Ipv4Addr>,
    target_answered: bool,
    queue: VecDeque<Ipv4Addr>,
    answered: Vec<Ipv4Addr>,
    rejected_by: Vec<Ipv4Addr>,
    empty_rounds: u32,
    version_mismatch: bool,
    not_found_reported: bool,
    search_start: Instant,
    retry_at: Option<Instant>,
    deadline_at: Option<Instant>,
    next_keepalive: Option<Instant>,
    last_data: Instant,
    last_pen: Option<Instant>,
    first_silence: Option<Instant>,
    status: String,
    udp: Option<UdpSocket>,
    tcp: Option<TcpStream>,
    connecting: Option<RawFd>,
    tcp_generation: u64,
    decoder: PacketDecoder,
}

impl WifiState {
    fn new(config: WifiStartConfig, callbacks: WifiCallbacks, stop: Arc<AtomicBool>) -> Self {
        let known = config.known;
        Self {
            config,
            callbacks,
            stop,
            state: State::Idle,
            buffer: Vec::new(),
            tablet_nonce: [0; NONCE_SIZE],
            pc_nonce: [0; NONCE_SIZE],
            probe_token: [0; TOKEN_SIZE],
            known,
            known_tried: false,
            target: None,
            target_answered: false,
            queue: VecDeque::new(),
            answered: Vec::new(),
            rejected_by: Vec::new(),
            empty_rounds: 0,
            version_mismatch: false,
            not_found_reported: false,
            search_start: Instant::now(),
            retry_at: None,
            deadline_at: None,
            next_keepalive: None,
            last_data: Instant::now(),
            last_pen: None,
            first_silence: None,
            status: String::new(),
            udp: None,
            tcp: None,
            connecting: None,
            tcp_generation: 0,
            decoder: PacketDecoder::new(),
        }
    }

    fn emit_event(&self, code: c_int, text: &str) {
        if let Some(callback) = self.callbacks.event {
            let text = CString::new(text).unwrap_or_else(|_| CString::new("").unwrap());
            unsafe { callback(self.callbacks.ctx, code, text.as_ptr()) };
        }
    }

    fn emit_data(&self, data: &[u8]) {
        if let Some(callback) = self.callbacks.data {
            if !data.is_empty() {
                unsafe { callback(self.callbacks.ctx, data.as_ptr(), data.len()) };
            }
        }
    }

    fn addresses(&self, kind: c_int) -> Vec<Ipv4Addr> {
        let Some(callback) = self.callbacks.addresses else {
            return Vec::new();
        };
        let mut raw = [0u32; 32];
        let count = unsafe { callback(self.callbacks.ctx, kind, raw.as_mut_ptr(), raw.len()) }
            .min(raw.len());
        raw[..count].iter().map(|&v| Ipv4Addr::from(v)).collect()
    }

    fn set_status(&mut self, message: &str) {
        if self.status == message {
            return;
        }
        self.status = message.to_string();
        self.emit_event(WIFI_EVENT_STATUS, message);
    }

    fn close_tcp_socket(&mut self) {
        self.tcp = None;
        if let Some(fd) = self.connecting.take() {
            unsafe { sys::close(fd) };
        }
        self.tcp_generation = self.tcp_generation.wrapping_add(1);
    }

    fn write_tcp_all(&mut self, data: &[u8]) -> bool {
        let stop = Arc::clone(&self.stop);
        let Some(stream) = self.tcp.as_mut() else {
            return false;
        };
        let mut written = 0;
        while written < data.len() {
            match stream.write(&data[written..]) {
                Ok(0) => return false,
                Ok(n) => written += n,
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    if !poll_one(stream.as_raw_fd(), sys::POLLOUT, 50, &stop) {
                        return false;
                    }
                }
                Err(_) => return false,
            }
        }
        true
    }

    fn update_search_status(&mut self) {
        if self.version_mismatch {
            return;
        }
        if !self.addresses(0).is_empty() {
            self.set_status(
                "WiFi: Joined the tablet's network. Waiting for StylusBridge on the tablet.",
            );
        } else if self.search_start.elapsed() < Duration::from_millis(NOT_FOUND_MS) {
            self.set_status("WiFi: Looking for the tablet...");
        } else {
            self.set_status(
                "WiFi: Can't find the tablet. Home WiFi: enter the address it shows. \
                 WiFi Direct: join the network it shows in this PC's WiFi settings.",
            );
            if !self.not_found_reported {
                self.not_found_reported = true;
                self.emit_event(WIFI_EVENT_NOT_FOUND, "");
            }
        }
    }

    fn send_probe(&mut self) {
        let token: [u8; TOKEN_SIZE] = random_bytes();
        self.probe_token = token;
        let mut message = [0u8; PROBE_SIZE];
        message[..4].copy_from_slice(MAGIC);
        message[4] = VERSION;
        message[5] = b'Q';
        message[6..].copy_from_slice(&token);
        let probes = self.addresses(1);
        if let Some(udp) = self.udp.as_ref() {
            for ip in probes {
                let _ = udp.send_to(
                    &message,
                    SocketAddr::new(IpAddr::V4(ip), self.config.port),
                );
            }
        }
    }

    fn try_connect(&mut self) {
        if self.state != State::Waiting {
            return;
        }
        self.update_search_status();
        self.send_probe();

        if self.queue.is_empty() {
            let mut candidates = self.answered.clone();
            candidates.extend(self.addresses(0));
            if let Some(known) = self.known {
                if self.rejected_by.is_empty() || !self.known_tried {
                    candidates.push(known);
                    self.known_tried = true;
                }
            }
            self.answered.clear();
            for address in candidates {
                if !self.queue.contains(&address) && !self.rejected_by.contains(&address) {
                    self.queue.push_back(address);
                }
            }
        }

        if let Some(address) = self.queue.pop_front() {
            self.connect_to(address, false);
            return;
        }

        if !self.rejected_by.is_empty() {
            self.empty_rounds += 1;
            if self.empty_rounds >= 2 {
                self.state = State::Idle;
                self.emit_event(WIFI_EVENT_PASSWORD_REJECTED, "");
                return;
            }
        }
        self.retry_at = Some(Instant::now() + Duration::from_millis(RETRY_MS));
    }

    fn connect_to(&mut self, address: Ipv4Addr, answered: bool) {
        self.retry_at = None;
        self.buffer.clear();
        self.target = Some(address);
        self.target_answered = answered;
        self.state = State::Connecting;
        self.deadline_at = Some(Instant::now() + Duration::from_millis(DEADLINE_MS));
        self.close_tcp_socket();

        match start_connect(address, self.config.port) {
            Ok(ConnectAttempt::Connected(stream)) => {
                self.tcp = Some(stream);
                self.tcp_connected();
            }
            Ok(ConnectAttempt::Pending(fd)) => self.connecting = Some(fd),
            Err(()) => self.drop_and_retry(),
        }
    }

    fn tcp_connected(&mut self) {
        self.state = State::AwaitHello;
        self.deadline_at = Some(Instant::now() + Duration::from_millis(DEADLINE_MS));
    }

    fn on_connect_ready(&mut self) {
        let Some(fd) = self.connecting.take() else {
            return;
        };
        match finish_connect(fd) {
            Ok(stream) => {
                self.tcp = Some(stream);
                self.tcp_connected();
            }
            Err(()) => self.drop_and_retry(),
        }
    }

    fn on_probe_answer(&mut self) {
        let mut received: Vec<(Vec<u8>, Ipv4Addr)> = Vec::new();
        if let Some(udp) = self.udp.as_ref() {
            loop {
                let mut data = [0u8; 64];
                match udp.recv_from(&mut data) {
                    Ok((n, sender)) => {
                        if let IpAddr::V4(ip) = sender.ip() {
                            received.push((data[..n].to_vec(), ip));
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }

        for (data, sender) in received {
            if data.len() != PROBE_SIZE
                || &data[..4] != MAGIC
                || data[5] != b'A'
                || data[6..] != self.probe_token
                || self.rejected_by.contains(&sender)
            {
                continue;
            }
            let still_trying =
                self.state == State::Connecting || self.state == State::AwaitHello;
            if still_trying && !self.target_answered && self.target != Some(sender) {
                self.state = State::Waiting;
                self.deadline_at = None;
                self.close_tcp_socket();
            }
            if self.state == State::Waiting {
                self.connect_to(sender, true);
            } else if self.target != Some(sender) && !self.answered.contains(&sender) {
                self.answered.push(sender);
            }
        }
    }

    fn handle_hello(&mut self) -> bool {
        if self.buffer.len() < HELLO_SIZE {
            return false;
        }
        if &self.buffer[..4] != MAGIC {
            self.drop_and_retry();
            return false;
        }
        if self.buffer[4] != VERSION {
            self.version_mismatch = true;
            self.set_status(
                "WiFi: The tablet runs a different version of StylusBridge. Update both apps.",
            );
            self.drop_and_retry();
            return false;
        }
        self.tablet_nonce.copy_from_slice(&self.buffer[5..HELLO_SIZE]);
        self.buffer.drain(..HELLO_SIZE);

        self.version_mismatch = false;
        self.pc_nonce = random_bytes();
        let mut message = Vec::with_capacity(5 + NONCE_SIZE + MAC_SIZE);
        message.extend_from_slice(MAGIC);
        message.push(VERSION);
        message.extend_from_slice(&self.pc_nonce);
        message.extend_from_slice(&pc_proof(
            &self.config.password,
            &self.tablet_nonce,
            &self.pc_nonce,
        ));
        if !self.write_tcp_all(&message) {
            self.drop_and_retry();
            return false;
        }
        self.state = State::AwaitResult;
        true
    }

    fn handle_result(&mut self) -> bool {
        if self.buffer.len() < RESULT_SIZE {
            return false;
        }
        if self.buffer[0] != 1 {
            if let Some(target) = self.target {
                self.rejected_by.push(target);
            }
            self.empty_rounds = 0;
            self.drop_and_retry();
            return false;
        }
        let expected = tablet_proof(&self.config.password, &self.tablet_nonce, &self.pc_nonce);
        if self.buffer[1..RESULT_SIZE] != expected {
            self.drop_and_retry();
            return false;
        }
        self.buffer.drain(..RESULT_SIZE);
        self.deadline_at = None;
        self.state = State::Streaming;
        self.decoder.reset();
        let now = Instant::now();
        self.last_data = now;
        self.last_pen = None;
        self.next_keepalive = Some(now + Duration::from_millis(KEEPALIVE_MS));
        self.known = self.target;
        self.queue.clear();
        self.rejected_by.clear();
        self.not_found_reported = false;
        if let Some(target) = self.target {
            self.emit_event(WIFI_EVENT_CONNECTED, &target.to_string());
        }
        true
    }

    fn drop_and_retry(&mut self) {
        if self.state == State::Idle || self.state == State::Waiting {
            return;
        }
        let was_streaming = self.state == State::Streaming;
        self.state = State::Waiting;
        self.deadline_at = None;
        self.next_keepalive = None;
        self.close_tcp_socket();
        self.retry_at = Some(Instant::now() + Duration::from_millis(RETRY_MS));
        if was_streaming {
            self.status.clear();
            self.search_start = Instant::now();
            self.emit_event(WIFI_EVENT_DISCONNECTED, "");
        }
    }

    fn note_silence(&mut self) {
        let drawing = self
            .last_pen
            .map(|pen| {
                pen.elapsed().saturating_sub(self.last_data.elapsed())
                    < Duration::from_millis(DRAWING_MS)
            })
            .unwrap_or(false);
        if !drawing {
            return;
        }
        if let Some(target) = self.target {
            if is_direct_address(target) {
                return;
            }
        }
        let now = Instant::now();
        let fire = match self.first_silence {
            None => {
                self.first_silence = Some(now);
                false
            }
            Some(first) if now.duration_since(first) > Duration::from_millis(PATTERN_MS) => {
                self.first_silence = Some(now);
                false
            }
            Some(_) => {
                self.first_silence = None;
                true
            }
        };
        if !fire {
            return;
        }
        let local = self
            .tcp
            .as_ref()
            .and_then(|stream| stream.local_addr().ok())
            .and_then(|addr| match addr.ip() {
                IpAddr::V4(ip) => Some(ip.to_string()),
                IpAddr::V6(_) => None,
            });
        if let Some(local) = local {
            self.emit_event(WIFI_EVENT_LOSES_TABLET, &local);
        }
    }

    fn check_link(&mut self) {
        if self.last_data.elapsed() > self.config.link_timeout {
            self.note_silence();
            self.drop_and_retry();
            return;
        }
        if !self.write_tcp_all(&[0u8]) {
            self.drop_and_retry();
        }
    }

    fn process_stream_data(&mut self, data: &[u8], now: Instant) {
        self.emit_data(data);
        let before = self.decoder.event_count();
        self.decoder.feed(data, |_| {});
        if self.config.raw_data_path || self.decoder.event_count() != before {
            self.last_pen = Some(now);
        }
    }

    fn on_tcp_readable(&mut self) {
        let mut incoming: Vec<u8> = Vec::new();
        let mut closed = false;
        if let Some(stream) = self.tcp.as_mut() {
            let mut buf = [0u8; 4096];
            loop {
                match stream.read(&mut buf) {
                    Ok(0) => {
                        closed = true;
                        break;
                    }
                    Ok(n) => incoming.extend_from_slice(&buf[..n]),
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => {
                        closed = true;
                        break;
                    }
                }
            }
        }
        if closed {
            self.drop_and_retry();
            return;
        }
        if incoming.is_empty() {
            return;
        }
        let now = Instant::now();
        match self.state {
            State::AwaitHello | State::AwaitResult => {
                self.buffer.extend_from_slice(&incoming);
                if self.state == State::AwaitHello && !self.handle_hello() {
                    return;
                }
                if self.state == State::AwaitResult && !self.handle_result() {
                    return;
                }
                if self.state != State::Streaming {
                    return;
                }
                let leftover = std::mem::take(&mut self.buffer);
                if !leftover.is_empty() {
                    self.process_stream_data(&leftover, now);
                }
            }
            State::Streaming => {
                self.last_data = now;
                self.process_stream_data(&incoming, now);
            }
            _ => {}
        }
    }
}

fn worker(config: WifiStartConfig, stop: Arc<AtomicBool>, callbacks: WifiCallbacks) {
    let mut state = WifiState::new(config, callbacks, Arc::clone(&stop));
    state.udp = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok().map(|udp| {
        let _ = udp.set_nonblocking(true);
        udp
    });
    state.search_start = Instant::now();
    state.last_data = Instant::now();
    state.state = State::Waiting;
    if stop.load(Ordering::Acquire) {
        return;
    }
    state.try_connect();

    while !stop.load(Ordering::Acquire) && state.state != State::Idle {
        let now = Instant::now();
        if let Some(at) = state.retry_at {
            if now >= at {
                state.retry_at = None;
                state.try_connect();
            }
        }
        if state.state == State::Idle {
            break;
        }
        if let Some(at) = state.deadline_at {
            if Instant::now() >= at {
                state.deadline_at = None;
                state.drop_and_retry();
            }
        }
        if state.state == State::Streaming {
            if let Some(at) = state.next_keepalive {
                if Instant::now() >= at {
                    state.next_keepalive = Some(Instant::now() + Duration::from_millis(KEEPALIVE_MS));
                    state.check_link();
                }
            }
        }
        if state.state == State::Idle || stop.load(Ordering::Acquire) {
            break;
        }

        let now = Instant::now();
        let mut timeout_ms = 50i32;
        for at in [state.retry_at, state.deadline_at, state.next_keepalive]
            .into_iter()
            .flatten()
        {
            let remaining = at.saturating_duration_since(now).as_millis();
            timeout_ms = timeout_ms.min(remaining.min(50) as i32);
        }

        let mut pfds: Vec<sys::PollFd> = Vec::new();
        let udp_idx = state.udp.as_ref().map(|udp| {
            pfds.push(sys::PollFd {
                fd: udp.as_raw_fd(),
                events: sys::POLLIN,
                revents: 0,
            });
            pfds.len() - 1
        });
        let tcp_generation_before = state.tcp_generation;
        let tcp_fd_before = state
            .connecting
            .or_else(|| state.tcp.as_ref().map(|stream| stream.as_raw_fd()));
        let tcp_idx = tcp_fd_before.map(|fd| {
            let events = if state.connecting.is_some() {
                sys::POLLOUT
            } else {
                sys::POLLIN
            };
            pfds.push(sys::PollFd {
                fd,
                events,
                revents: 0,
            });
            pfds.len() - 1
        });

        if pfds.is_empty() {
            std::thread::sleep(Duration::from_millis(timeout_ms.max(1) as u64));
            continue;
        }
        let rc = unsafe { sys::poll(pfds.as_mut_ptr(), pfds.len() as c_ulong, timeout_ms) };
        if rc < 0 {
            if errno() == sys::EINTR {
                continue;
            }
            break;
        }
        if rc == 0 {
            continue;
        }

        if let Some(idx) = udp_idx {
            if pfds[idx].revents & sys::POLLIN != 0 {
                state.on_probe_answer();
            }
        }
        if let Some(idx) = tcp_idx {
            let tcp_fd_now = state
                .connecting
                .or_else(|| state.tcp.as_ref().map(|stream| stream.as_raw_fd()));
            if state.tcp_generation == tcp_generation_before
                && tcp_fd_now == tcp_fd_before
                && pfds[idx].revents != 0
            {
                if state.connecting.is_some() {
                    state.on_connect_ready();
                } else {
                    state.on_tcp_readable();
                }
            }
        }
    }

    if state.state == State::Streaming {
        state.emit_event(WIFI_EVENT_DISCONNECTED, "");
    }
    state.close_tcp_socket();
}

#[no_mangle]
pub extern "C" fn ink_wifi_new(
    ctx: *mut c_void,
    event: Option<WifiEventCb>,
    data: Option<WifiDataCb>,
    addresses: Option<WifiAddressesCb>,
) -> *mut WifiRunner {
    Box::into_raw(Box::new(WifiRunner::new(WifiCallbacks {
        ctx,
        event,
        data,
        addresses,
    })))
}

#[no_mangle]
pub unsafe extern "C" fn ink_wifi_start(
    handle: *mut WifiRunner,
    port: u16,
    password: *const c_char,
    known_ipv4: u32,
    link_timeout_ms: u64,
    raw_data_path: bool,
) {
    if handle.is_null() || password.is_null() {
        return;
    }
    let Ok(password) = CStr::from_ptr(password).to_str() else {
        return;
    };
    let known = if known_ipv4 == 0 {
        None
    } else {
        Some(Ipv4Addr::from(known_ipv4))
    };
    let config = WifiStartConfig {
        port,
        password: password.to_string(),
        known,
        link_timeout: Duration::from_millis(link_timeout_ms.max(1)),
        raw_data_path,
    };
    (*handle).start(config);
}

#[no_mangle]
pub unsafe extern "C" fn ink_wifi_stop(handle: *mut WifiRunner) {
    if !handle.is_null() {
        (*handle).stop();
    }
}

#[no_mangle]
pub unsafe extern "C" fn ink_wifi_free(handle: *mut WifiRunner) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::PenPacket;

    struct Sink {
        events: Mutex<Vec<(c_int, String)>>,
        data: Mutex<Vec<u8>>,
    }

    unsafe extern "C" fn event_cb(ctx: *mut c_void, code: c_int, text: *const c_char) {
        let sink = &*(ctx as *const Sink);
        let text = if text.is_null() {
            String::new()
        } else {
            CStr::from_ptr(text).to_string_lossy().into_owned()
        };
        sink.events.lock().unwrap().push((code, text));
    }

    unsafe extern "C" fn data_cb(ctx: *mut c_void, data: *const u8, len: usize) {
        let sink = &*(ctx as *const Sink);
        if !data.is_null() && len > 0 {
            sink.data
                .lock()
                .unwrap()
                .extend_from_slice(std::slice::from_raw_parts(data, len));
        }
    }

    unsafe extern "C" fn addresses_cb(
        _ctx: *mut c_void,
        kind: c_int,
        out: *mut u32,
        cap: usize,
    ) -> usize {
        if kind == 1 && cap > 0 {
            *out = u32::from(Ipv4Addr::new(127, 0, 0, 1));
            1
        } else {
            0
        }
    }

    fn packet(x: i32) -> [u8; crate::wire::PACKET_SIZE] {
        PenPacket {
            tool_type: 2,
            action: 2,
            x,
            y: 0,
            pressure: 2048,
            tilt_x: 0,
            tilt_y: 0,
        }
        .to_bytes()
    }

    #[test]
    fn discovery_handshake_and_streaming() {
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let udp = UdpSocket::bind(("127.0.0.1", port)).unwrap();
        udp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();

        let tablet = std::thread::spawn(move || {
            let mut question = [0u8; 64];
            let (n, sender) = udp.recv_from(&mut question).unwrap();
            assert_eq!(n, PROBE_SIZE);
            let mut answer = question[..n].to_vec();
            answer[5] = b'A';
            udp.send_to(&answer, sender).unwrap();

            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut hello = Vec::new();
            hello.extend_from_slice(MAGIC);
            hello.push(VERSION);
            hello.extend_from_slice(&[7u8; NONCE_SIZE]);
            stream.write_all(&hello).unwrap();

            let mut reply = [0u8; 53];
            stream.read_exact(&mut reply).unwrap();
            let pc_nonce = &reply[5..21];
            let mut result = vec![1u8];
            result.extend_from_slice(&tablet_proof("secret", &[7u8; NONCE_SIZE], pc_nonce));
            result.extend_from_slice(&packet(1));
            result.extend_from_slice(&packet(2));
            stream.write_all(&result).unwrap();
            std::thread::sleep(Duration::from_millis(300));
            let _ = stream.write_all(&packet(3));
            std::thread::sleep(Duration::from_millis(100));
        });

        let sink = Sink {
            events: Mutex::new(Vec::new()),
            data: Mutex::new(Vec::new()),
        };
        let runner = WifiRunner::new(WifiCallbacks {
            ctx: &sink as *const Sink as *mut c_void,
            event: Some(event_cb),
            data: Some(data_cb),
            addresses: Some(addresses_cb),
        });
        runner.start(WifiStartConfig {
            port,
            password: "secret".to_string(),
            known: None,
            link_timeout: Duration::from_secs(3),
            raw_data_path: true,
        });

        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline && sink.data.lock().unwrap().len() < 66 {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(sink.data.lock().unwrap().len(), 66);
        assert!(sink
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|(code, _)| *code == WIFI_EVENT_CONNECTED));

        runner.stop();
        assert!(sink
            .events
            .lock()
            .unwrap()
            .iter()
            .any(|(code, _)| *code == WIFI_EVENT_DISCONNECTED));
        tablet.join().unwrap();
    }
}
