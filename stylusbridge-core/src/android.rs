//! Android native hot path: tilt math, packet packing, and lock-free-ish ring
//! queue. Called once per `MotionEvent` through JNI (one transition per event,
//! not one per historical sample).
//!
//! Kotlin keeps Android framework APIs (USB/TCP/Bluetooth lifecycles, Compose
//! UI) and calls `NativeCore.waitForDataAndDrain` from its writer threads.

use std::sync::Arc;
use std::time::Duration;

use crate::ring::DefaultRing;
#[cfg_attr(not(any(test, target_os = "android")), allow(unused_imports))]
use crate::wire::{PenPacket, PACKET_SIZE};

const DEGREES: f32 = 180.0 / std::f32::consts::PI;
const COORD_MAX: i32 = 32767;
const PRESSURE_MAX: i32 = 4096;
const STRIDE: usize = 7;

#[inline]
fn kotlin_round(value: f32) -> i32 {
    (value + 0.5).floor() as i32
}

/// Interleaved sample layout: `[toolType, action, x, y, pressure, tiltRad, orientationRad]`.
#[inline]
pub fn tilt_degrees(tilt_rad: f32, orientation_rad: f32) -> (i32, i32) {
    let sin_tilt = (tilt_rad as f64).sin() as f32;
    let cos_tilt = (tilt_rad as f64).cos() as f32;
    let sin_orientation = (orientation_rad as f64).sin() as f32;
    let cos_orientation = (orientation_rad as f64).cos() as f32;
    let x = ((-sin_orientation * sin_tilt) as f64).atan2(cos_tilt as f64) as f32 * DEGREES;
    let y = ((cos_orientation * sin_tilt) as f64).atan2(cos_tilt as f64) as f32 * DEGREES;
    (kotlin_round(x), kotlin_round(y))
}

#[inline]
pub fn encode_sample(
    tool_type: i32,
    action: i32,
    x: f32,
    y: f32,
    pressure: f32,
    tilt_rad: f32,
    orientation_rad: f32,
    width: f32,
    height: f32,
) -> PenPacket {
    let final_x = (((x / width) * COORD_MAX as f32) as i32).clamp(0, COORD_MAX);
    let final_y = (((y / height) * COORD_MAX as f32) as i32).clamp(0, COORD_MAX);
    let pressure_int = ((pressure * PRESSURE_MAX as f32) as i32).clamp(0, PRESSURE_MAX);
    let (tilt_x, tilt_y) = tilt_degrees(tilt_rad, orientation_rad);
    PenPacket {
        tool_type: tool_type as u8,
        action: action as u8,
        x: final_x,
        y: final_y,
        pressure: pressure_int,
        tilt_x,
        tilt_y,
    }
}

pub struct NativeSession {
    ring: Arc<DefaultRing>,
}

impl Default for NativeSession {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeSession {
    pub fn new() -> Self {
        Self {
            ring: Arc::new(DefaultRing::new()),
        }
    }

    pub fn ring(&self) -> Arc<DefaultRing> {
        Arc::clone(&self.ring)
    }

    /// Encodes `count` historical/current samples in one call with no allocation.
    pub fn on_motion_event(&self, width: f32, height: f32, samples: &[f32], count: usize) {
        if width <= 0.0 || height <= 0.0 {
            return;
        }
        let n = count.min(samples.len() / STRIDE);
        for i in 0..n {
            let s = &samples[i * STRIDE..(i + 1) * STRIDE];
            self.ring.write(encode_sample(
                s[0] as i32, s[1] as i32, s[2], s[3], s[4], s[5], s[6], width, height,
            ));
        }
    }

    pub fn write_packet(&self, tool_type: i32, action: i32, x: i32, y: i32) {
        self.ring.write(PenPacket {
            tool_type: tool_type as u8,
            action: action as u8,
            x,
            y,
            ..PenPacket::default()
        });
    }

    pub fn write_bytes(&self, data: &[u8]) -> bool {
        self.ring.write_bytes(data)
    }

    pub fn wait_for_data_and_drain_count(&self, out: &mut [u8], timeout: Duration) -> usize {
        self.ring.wait_for_data_and_drain_count(out, timeout)
    }

    pub fn wait_for_data_and_drain(&self, out: &mut [u8], timeout: Duration) -> bool {
        self.wait_for_data_and_drain_count(out, timeout) > 0
    }

    pub fn clear(&self) {
        self.ring.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.ring.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilt_matches_kotlin_formulas() {
        let (x, y) = tilt_degrees(0.5, 0.0);
        assert_eq!(x, 0);
        assert_eq!(y, (0.5_f32.sin().atan2(0.5_f32.cos()) * DEGREES).round() as i32);
        assert_eq!(y, 29);

        let (x, y) = tilt_degrees(0.0, 1.2);
        assert_eq!((x, y), (0, 0));
    }

    #[test]
    fn encode_and_drain() {
        let session = NativeSession::new();
        let samples = [2.0, 2.0, 100.0, 200.0, 0.5, 0.5, 0.0];
        session.on_motion_event(1000.0, 1000.0, &samples, 1);
        let mut out = [0u8; PACKET_SIZE * 4];
        assert!(session.wait_for_data_and_drain(&mut out, Duration::from_millis(50)));
        let p = PenPacket::from_bytes(&out[..PACKET_SIZE].try_into().unwrap());
        assert_eq!(p.x, 3276);
        assert_eq!(p.y, 6553);
        assert_eq!(p.pressure, 2048);
        assert_eq!(p.tilt_x, 0);
        assert_eq!(p.tilt_y, 29);
    }

    #[test]
    fn tablet_size_packet() {
        let session = NativeSession::new();
        session.write_packet(100, 64, 2560, 1600);
        let mut out = [0u8; PACKET_SIZE];
        assert!(session.wait_for_data_and_drain(&mut out, Duration::from_millis(50)));
        assert_eq!(PenPacket::from_bytes(&out), PenPacket::tablet_size(2560, 1600));
    }

    #[test]
    fn wait_reports_exact_drained_byte_count() {
        let session = NativeSession::new();
        let samples = [2.0, 2.0, 100.0, 200.0, 0.5, 0.5, 0.0];
        session.on_motion_event(1000.0, 1000.0, &samples, 1);
        let mut out = [0u8; PACKET_SIZE * 4];
        assert_eq!(
            session.wait_for_data_and_drain_count(&mut out, Duration::from_millis(50)),
            PACKET_SIZE
        );
    }
}

#[cfg(target_os = "android")]
mod jni_bindings {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::os::unix::io::FromRawFd;
    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::{Arc, Mutex, OnceLock};
    use std::time::Duration;

    use jni::objects::{GlobalRef, JByteArray, JClass, JFloatArray, JObject, JValue};
    use jni::sys::{jarray, jboolean, jbyte, jfloat, jint, jlong, jsize};
    use jni::{JNIEnv, JavaVM};

    use super::NativeSession;
    use crate::ring::DefaultRing;
    use crate::transport::{FdTransport, TransportControl, TransportState, HEARTBEAT_INTERVAL};
    use crate::wire::PenPacket;

    static SESSIONS: OnceLock<Mutex<HashMap<jlong, Arc<NativeSession>>>> = OnceLock::new();
    static NEXT_HANDLE: AtomicI64 = AtomicI64::new(1);
    static TRANSPORTS: OnceLock<Mutex<HashMap<jlong, Arc<dyn TransportControl>>>> = OnceLock::new();
    static NEXT_TRANSPORT: AtomicI64 = AtomicI64::new(1);

    fn transports() -> &'static Mutex<HashMap<jlong, Arc<dyn TransportControl>>> {
        TRANSPORTS.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn insert_transport(transport: Arc<dyn TransportControl>) -> jlong {
        let handle = NEXT_TRANSPORT.fetch_add(1, Ordering::Relaxed);
        transports()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(handle, transport);
        handle
    }

    fn get_transport(handle: jlong) -> Option<Arc<dyn TransportControl>> {
        transports()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&handle)
            .cloned()
    }

    fn close_owned_fd(fd: jint) {
        if fd >= 0 {
            unsafe { drop(std::fs::File::from_raw_fd(fd)) };
        }
    }

    const STREAM_SCRATCH: usize = 256 * crate::wire::PACKET_SIZE;

    struct StreamResources {
        vm: JavaVM,
        stream: GlobalRef,
        writer: std::thread::JoinHandle<()>,
    }

    struct JavaStreamTransport {
        state: Arc<TransportState>,
        resources: Mutex<Option<StreamResources>>,
    }

    impl JavaStreamTransport {
        fn start(ring: Arc<DefaultRing>, env: &JNIEnv, stream: JObject) -> Option<Arc<Self>> {
            let vm = env.get_java_vm().ok()?;
            let worker_vm = env.get_java_vm().ok()?;
            let stream_ref = env.new_global_ref(stream).ok()?;
            let worker_stream = stream_ref.clone();
            let state = TransportState::new();
            let worker_state = Arc::clone(&state);
            let writer = std::thread::Builder::new()
                .name("stylusbridge-stream-writer".into())
                .spawn(move || {
                    let mut env = match worker_vm.attach_current_thread_as_daemon() {
                        Ok(env) => env,
                        Err(_) => {
                            worker_state.signal_closed();
                            return;
                        }
                    };
                    let array = match env.new_byte_array(STREAM_SCRATCH as jsize) {
                        Ok(array) => array,
                        Err(_) => {
                            worker_state.signal_closed();
                            return;
                        }
                    };
                    let array_ref = match env.new_global_ref(array) {
                        Ok(array_ref) => array_ref,
                        Err(_) => {
                            worker_state.signal_closed();
                            return;
                        }
                    };
                    let mut scratch = [0u8; STREAM_SCRATCH];
                    while !worker_state.is_closed() {
                        let n = ring.wait_for_data_and_drain_count(&mut scratch, HEARTBEAT_INTERVAL);
                        if worker_state.is_closed() {
                            break;
                        }
                        let data: &[u8] = if n > 0 {
                            &scratch[..n]
                        } else {
                            PenPacket::HEARTBEAT.as_slice()
                        };
                        let signed: &[jbyte] = unsafe {
                            std::slice::from_raw_parts(data.as_ptr() as *const jbyte, data.len())
                        };
                        let arr: JByteArray =
                            unsafe { JByteArray::from_raw(array_ref.as_obj().as_raw() as jarray) };
                        if env.set_byte_array_region(arr, 0, signed).is_err() {
                            let _ = env.exception_clear();
                            worker_state.signal_closed();
                            break;
                        }
                        let call = env.call_method(
                            worker_stream.as_obj(),
                            "write",
                            "([BII)V",
                            &[
                                JValue::Object(array_ref.as_obj()),
                                JValue::Int(0),
                                JValue::Int(data.len() as jint),
                            ],
                        );
                        if call.is_err() || env.exception_check().unwrap_or(false) {
                            let _ = env.exception_clear();
                            worker_state.signal_closed();
                            break;
                        }
                    }
                })
                .ok()?;
            Some(Arc::new(Self {
                state,
                resources: Mutex::new(Some(StreamResources {
                    vm,
                    stream: stream_ref,
                    writer,
                })),
            }))
        }
    }

    impl TransportControl for JavaStreamTransport {
        fn wait_closed(&self, timeout: Duration) -> bool {
            self.state.wait_closed(timeout)
        }

        fn stop(&self) {
            let mut guard = self
                .resources
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            self.state.signal_closed();
            if let Some(resources) = guard.take() {
                if let Ok(mut env) = resources.vm.attach_current_thread_as_daemon() {
                    let _ = env.call_method(resources.stream.as_obj(), "close", "()V", &[]);
                    let _ = env.exception_clear();
                }
                let _ = resources.writer.join();
            }
        }
    }

    impl Drop for JavaStreamTransport {
        fn drop(&mut self) {
            self.stop();
        }
    }

    thread_local! {
        static FLOAT_SCRATCH: RefCell<Vec<f32>> = RefCell::new(Vec::new());
        static BYTE_SCRATCH: RefCell<Vec<u8>> = RefCell::new(Vec::new());
    }

    fn sessions() -> &'static Mutex<HashMap<jlong, Arc<NativeSession>>> {
        SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn get_session(handle: jlong) -> Option<Arc<NativeSession>> {
        sessions()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&handle)
            .cloned()
    }

    #[no_mangle]
    pub extern "system" fn Java_com_stylusbridge_NativeCore_nativeCreate(
        _env: JNIEnv,
        _class: JClass,
    ) -> jlong {
        let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
        sessions()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(handle, Arc::new(NativeSession::new()));
        handle
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeDestroy(
        _env: JNIEnv,
        _class: JClass,
        handle: jlong,
    ) {
        sessions()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&handle);
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeOnMotionEvent(
        env: JNIEnv,
        _class: JClass,
        handle: jlong,
        width: jfloat,
        height: jfloat,
        samples: JFloatArray,
        count: jint,
    ) {
        if count <= 0 {
            return;
        }
        let needed = (count as usize) * super::STRIDE;
        let available = match env.get_array_length(&samples) {
            Ok(l) if l >= 0 => l as usize,
            _ => return,
        };
        if available < needed {
            return;
        }
        let Some(session) = get_session(handle) else {
            return;
        };
        FLOAT_SCRATCH.with(|cell| {
            let mut buf = cell.borrow_mut();
            if buf.len() < needed {
                buf.resize(needed, 0.0);
            }
            if env.get_float_array_region(samples, 0, &mut buf[..needed]).is_ok() {
                session.on_motion_event(width, height, &buf[..needed], count as usize);
            }
        });
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeWritePacket(
        _env: JNIEnv,
        _class: JClass,
        handle: jlong,
        tool_type: jint,
        action: jint,
        x: jint,
        y: jint,
    ) {
        if let Some(session) = get_session(handle) {
            session.write_packet(tool_type, action, x, y);
        }
    }

    /// Returns the number of bytes copied into `dst` (0 on timeout).
    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeDrain(
        env: JNIEnv,
        _class: JClass,
        handle: jlong,
        dst: JByteArray,
        timeout_ms: jlong,
    ) -> jsize {
        let Some(session) = get_session(handle) else {
            return 0;
        };
        let len = match env.get_array_length(&dst) {
            Ok(l) if l > 0 => l as usize,
            _ => return 0,
        };
        BYTE_SCRATCH.with(|cell| {
            let mut buf = cell.borrow_mut();
            buf.resize(len, 0);
            let n = session.wait_for_data_and_drain_count(
                &mut buf[..len],
                Duration::from_millis(timeout_ms.max(0) as u64),
            );
            if n == 0 {
                return 0;
            }
            let signed: &[jbyte] =
                unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const jbyte, n) };
            if env.set_byte_array_region(&dst, 0, signed).is_err() {
                return 0;
            }
            n as jsize
        })
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeWriteBytes(
        env: JNIEnv,
        _class: JClass,
        handle: jlong,
        data: JByteArray,
        off: jint,
        len: jint,
    ) -> jboolean {
        if len != super::PACKET_SIZE as jint || off < 0 {
            return 0;
        }
        let available = match env.get_array_length(&data) {
            Ok(l) if l >= 0 => l as usize,
            _ => return 0,
        };
        if (off as usize) + (len as usize) > available {
            return 0;
        }
        let Some(session) = get_session(handle) else {
            return 0;
        };
        let mut raw = [0i8; super::PACKET_SIZE];
        if env.get_byte_array_region(data, off, &mut raw).is_err() {
            return 0;
        }
        let bytes: [u8; super::PACKET_SIZE] = std::array::from_fn(|i| raw[i] as u8);
        if session.write_bytes(&bytes) { 1 } else { 0 }
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeClear(
        _env: JNIEnv,
        _class: JClass,
        handle: jlong,
    ) {
        if let Some(session) = get_session(handle) {
            session.clear();
        }
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeIsEmpty(
        _env: JNIEnv,
        _class: JClass,
        handle: jlong,
    ) -> jboolean {
        match get_session(handle) {
            Some(session) if session.is_empty() => 1,
            Some(_) => 0,
            None => 1,
        }
    }

    /// Starts a writer thread owning `fd`. A positive `link_timeout_ms` also
    /// starts a keep-alive reader that closes the link after that much silence.
    /// Ownership of `fd` always transfers to Rust.
    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeTransportStartFd(
        _env: JNIEnv,
        _class: JClass,
        ring_handle: jlong,
        fd: jint,
        link_timeout_ms: jlong,
    ) -> jlong {
        if fd < 0 {
            return 0;
        }
        let Some(session) = get_session(ring_handle) else {
            close_owned_fd(fd);
            return 0;
        };
        let link_timeout = if link_timeout_ms > 0 {
            Some(Duration::from_millis(link_timeout_ms as u64))
        } else {
            None
        };
        let transport: Arc<dyn TransportControl> =
            FdTransport::start(session.ring(), fd, link_timeout);
        insert_transport(transport)
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeTransportStartStream(
        env: JNIEnv,
        _class: JClass,
        ring_handle: jlong,
        stream: JObject,
    ) -> jlong {
        let Some(session) = get_session(ring_handle) else {
            return 0;
        };
        match JavaStreamTransport::start(session.ring(), &env, stream) {
            Some(transport) => insert_transport(transport),
            None => 0,
        }
    }

    /// Blocks up to `timeout_ms` and returns true once the transport ended.
    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeTransportWaitClosed(
        _env: JNIEnv,
        _class: JClass,
        handle: jlong,
        timeout_ms: jlong,
    ) -> jboolean {
        match get_transport(handle) {
            Some(transport) => {
                if transport.wait_closed(Duration::from_millis(timeout_ms.max(0) as u64)) {
                    1
                } else {
                    0
                }
            }
            None => 1,
        }
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeTransportStop(
        _env: JNIEnv,
        _class: JClass,
        handle: jlong,
    ) {
        if let Some(transport) = get_transport(handle) {
            transport.stop();
        }
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeTransportDestroy(
        _env: JNIEnv,
        _class: JClass,
        handle: jlong,
    ) {
        let removed = transports()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&handle);
        if let Some(transport) = removed {
            transport.stop();
        }
    }
}
