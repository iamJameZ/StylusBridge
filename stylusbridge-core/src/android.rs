//! Android native hot path: tilt math, packet packing, and lock-free-ish ring
//! queue. Called once per `MotionEvent` through JNI (one transition per event,
//! not one per historical sample).
//!
//! Kotlin keeps Android framework APIs (USB/TCP/Bluetooth lifecycles, Compose
//! UI) and calls `NativeCore.waitForDataAndDrain` from its writer threads.

use std::time::Duration;

use crate::ring::DefaultRing;
#[cfg_attr(not(any(test, target_os = "android")), allow(unused_imports))]
use crate::wire::{PenPacket, PACKET_SIZE};

const DEGREES: f32 = 180.0 / std::f32::consts::PI;
const COORD_MAX: i32 = 32767;
const PRESSURE_MAX: i32 = 4096;
const STRIDE: usize = 7;

/// Interleaved sample layout: `[toolType, action, x, y, pressure, tiltRad, orientationRad]`.
#[inline]
pub fn tilt_degrees(tilt_rad: f32, orientation_rad: f32) -> (i32, i32) {
    let sin_tilt = tilt_rad.sin();
    let cos_tilt = tilt_rad.cos();
    let x = (-orientation_rad.sin() * sin_tilt).atan2(cos_tilt) * DEGREES;
    let y = (orientation_rad.cos() * sin_tilt).atan2(cos_tilt) * DEGREES;
    (x.round() as i32, y.round() as i32)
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
    ring: DefaultRing,
}

impl Default for NativeSession {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeSession {
    pub fn new() -> Self {
        Self {
            ring: DefaultRing::new(),
        }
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

    pub fn wait_for_data_and_drain(&self, out: &mut [u8], timeout: Duration) -> bool {
        self.ring.wait_for_data_and_drain(out, timeout)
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
}

#[cfg(target_os = "android")]
mod jni_bindings {
    use jni::objects::JByteArray;
    use jni::sys::{jboolean, jint, jlong, jsize};
    use jni::JNIEnv;
    use std::time::Duration;

    use super::NativeSession;

    unsafe fn session(handle: jlong) -> &'static NativeSession {
        &*(handle as *const NativeSession)
    }

    #[no_mangle]
    pub extern "system" fn Java_com_stylusbridge_NativeCore_nativeCreate(
        _env: JNIEnv,
        _class: jni::objects::JClass,
    ) -> jlong {
        Box::into_raw(Box::new(NativeSession::new())) as jlong
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeDestroy(
        _env: JNIEnv,
        _class: jni::objects::JClass,
        handle: jlong,
    ) {
        if handle != 0 {
            drop(Box::from_raw(handle as *mut NativeSession));
        }
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeOnMotionEvent(
        env: JNIEnv,
        _class: jni::objects::JClass,
        handle: jlong,
        width: jni::sys::jfloat,
        height: jni::sys::jfloat,
        samples: jni::objects::JFloatArray,
        count: jint,
    ) {
        if handle == 0 || count <= 0 {
            return;
        }
        let needed = (count as usize) * super::STRIDE;
        let mut buf = vec![0.0f32; needed];
        if env.get_float_array_region(samples, 0, &mut buf).is_ok() {
            session(handle).on_motion_event(width, height, &buf, count as usize);
        }
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeWritePacket(
        _env: JNIEnv,
        _class: jni::objects::JClass,
        handle: jlong,
        tool_type: jint,
        action: jint,
        x: jint,
        y: jint,
    ) {
        if handle != 0 {
            session(handle).write_packet(tool_type, action, x, y);
        }
    }

    /// Returns the number of bytes copied into `dst` (0 on timeout).
    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeDrain(
        env: JNIEnv,
        _class: jni::objects::JClass,
        handle: jlong,
        dst: JByteArray,
        timeout_ms: jlong,
    ) -> jsize {
        if handle == 0 {
            return 0;
        }
        let len = match env.get_array_length(&dst) {
            Ok(l) => l as usize,
            Err(_) => return 0,
        };
        let mut buf = vec![0u8; len];
        let got = session(handle)
            .wait_for_data_and_drain(&mut buf, Duration::from_millis(timeout_ms.max(0) as u64));
        if !got || len == 0 {
            return 0;
        }
        let signed: Vec<jni::sys::jbyte> = buf[..len].iter().map(|&b| b as i8).collect();
        if env.set_byte_array_region(&dst, 0, &signed).is_err() {
            return 0;
        }
        len as jsize
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeWriteBytes(
        env: JNIEnv,
        _class: jni::objects::JClass,
        handle: jlong,
        data: JByteArray,
        off: jint,
        len: jint,
    ) -> jboolean {
        if handle == 0 || len != super::PACKET_SIZE as jint {
            return 0;
        }
        let mut raw = vec![0i8; len as usize];
        if env.get_byte_array_region(data, off, &mut raw).is_err() {
            return 0;
        }
        let bytes: Vec<u8> = raw.iter().map(|&b| b as u8).collect();
        if session(handle).write_bytes(&bytes) { 1 } else { 0 }
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeClear(
        _env: JNIEnv,
        _class: jni::objects::JClass,
        handle: jlong,
    ) {
        if handle != 0 {
            session(handle).clear();
        }
    }

    #[no_mangle]
    pub unsafe extern "system" fn Java_com_stylusbridge_NativeCore_nativeIsEmpty(
        _env: JNIEnv,
        _class: jni::objects::JClass,
        handle: jlong,
    ) -> jboolean {
        if handle == 0 {
            return 1;
        }
        if session(handle).is_empty() { 1 } else { 0 }
    }
}
