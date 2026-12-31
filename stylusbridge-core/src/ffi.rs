//! C ABI for the Qt/C++20 desktop client. Generate a header with cbindgen or
//! use the checked-in `stylusbridge-desktop/inkbridge.h`.

use std::ffi::{c_char, c_int};
use std::ptr;
use std::sync::{Mutex, MutexGuard};

use crate::crypto::{pc_proof, tablet_proof, MAC_SIZE, NONCE_SIZE};
use crate::geometry::Rect;
use crate::pressure::{Point, PressureCurve, POINT_COUNT};
use crate::stylus::{PenButton, StylusEngine};
use crate::uinput::{Frame, UinputWriter};
use crate::wire::{Decoded, PacketDecoder};

struct Inner {
    engine: StylusEngine,
    writer: UinputWriter,
    decoder: PacketDecoder,
}

pub struct InkStylus {
    inner: Mutex<Inner>,
}

impl Inner {
    fn flush(&self, frame: Option<Frame>) -> c_int {
        let Some(frame) = frame else {
            return 0;
        };
        match self.writer.write_frame(frame.as_slice()) {
            Ok(()) => 1,
            Err(_) => -1,
        }
    }
}

impl InkStylus {
    fn new() -> Self {
        let engine = StylusEngine::new();
        engine.start_watchdog();
        Self {
            inner: Mutex::new(Inner {
                engine,
                writer: UinputWriter::new(),
                decoder: PacketDecoder::new(),
            }),
        }
    }
}

unsafe fn with_inner<R>(handle: *mut InkStylus, f: impl FnOnce(&mut Inner) -> R) -> Option<R> {
    if handle.is_null() {
        return None;
    }
    let stylus = &*handle;
    let mut guard: MutexGuard<'_, Inner> =
        stylus.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    Some(f(&mut guard))
}

fn copy_error(err: Result<(), String>, buf: *mut c_char, len: usize) -> c_int {
    match err {
        Ok(()) => 0,
        Err(msg) => {
            if !buf.is_null() && len > 0 {
                let bytes = msg.as_bytes();
                let n = bytes.len().min(len - 1);
                unsafe {
                    ptr::copy_nonoverlapping(bytes.as_ptr(), buf as *mut u8, n);
                    *buf.add(n) = 0;
                }
            }
            -1
        }
    }
}

#[no_mangle]
pub extern "C" fn ink_stylus_new() -> *mut InkStylus {
    Box::into_raw(Box::new(InkStylus::new()))
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_free(handle: *mut InkStylus) {
    if !handle.is_null() {
        drop(Box::from_raw(handle));
    }
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_init_uinput(
    handle: *mut InkStylus,
    name: *const c_char,
    err_buf: *mut c_char,
    err_len: usize,
) -> c_int {
    if handle.is_null() {
        return -1;
    }
    let name = if name.is_null() {
        "pen-emu".to_string()
    } else {
        std::ffi::CStr::from_ptr(name).to_string_lossy().into_owned()
    };
    with_inner(handle, |inner| {
        let res = inner.writer.init(&name);
        let code = copy_error(res, err_buf, err_len);
        if code == 0 {
            inner.engine.set_ready(true);
        }
        code
    })
    .unwrap_or(-1)
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_destroy_uinput(handle: *mut InkStylus) {
    let _ = with_inner(handle, |inner| {
        inner.writer.destroy();
        inner.engine.set_ready(false);
        let _ = inner.engine.release_pen();
    });
}

/// Decodes all bytes in `data` and emits exactly one `/dev/uinput` write per
/// frame. Returns bitmask: 1 = at least one pen frame written, 2 = tablet size
/// changed (caller should emit `tabletSizeChanged()`), negative = write error.
#[no_mangle]
pub unsafe extern "C" fn ink_stylus_feed(
    handle: *mut InkStylus,
    data: *const u8,
    len: usize,
) -> c_int {
    if data.is_null() || len == 0 {
        return 0;
    }
    let bytes = std::slice::from_raw_parts(data, len);
    with_inner(handle, |inner| {
        let Inner {
            engine,
            writer,
            decoder,
        } = inner;
        let mut result: c_int = 0;
        let mut write_error = false;

        decoder.feed(bytes, |decoded| match decoded {
            Decoded::Heartbeat => engine.note_stream_alive(),
            Decoded::TabletSize { width, height } => {
                if engine.set_tablet_size(width, height) {
                    result |= 2;
                }
            }
            Decoded::Event(event) => {
                if let Some(frame) = engine.on_event(&event) {
                    if writer.write_frame(frame.as_slice()).is_err() {
                        write_error = true;
                    }
                }
                result |= 1;
            }
        });

        if write_error {
            -1
        } else {
            result
        }
    })
    .unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_note_stream_alive(handle: *mut InkStylus) {
    let _ = with_inner(handle, |inner| {
        inner.engine.note_stream_alive();
    });
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_release_pen(handle: *mut InkStylus) {
    let _ = with_inner(handle, |inner| {
        let frame = inner.engine.release_pen();
        let _ = inner.flush(frame);
    });
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_watchdog_tick(handle: *mut InkStylus) {
    let _ = with_inner(handle, |inner| {
        let frame = inner.engine.watchdog_tick();
        let _ = inner.flush(frame);
    });
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_target_screen(
    handle: *mut InkStylus,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) {
    let _ = with_inner(handle, |inner| {
        inner.engine.set_target_screen(Rect { x, y, width: w, height: h });
    });
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_total_geometry(
    handle: *mut InkStylus,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) {
    let _ = with_inner(handle, |inner| {
        inner.engine.set_total_desktop(Rect { x, y, width: w, height: h });
    });
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_input_resolution(handle: *mut InkStylus, w: i32, h: i32) {
    let _ = with_inner(handle, |inner| {
        inner.engine.set_input_resolution(w, h);
    });
}

/// Returns 1 if the size is new (and `tabletSizeChanged` should be emitted).
#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_tablet_size(
    handle: *mut InkStylus,
    w: i32,
    h: i32,
) -> c_int {
    with_inner(handle, |inner| i32::from(inner.engine.set_tablet_size(w, h))).unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_tablet_size(
    handle: *mut InkStylus,
    w: *mut i32,
    h: *mut i32,
) -> bool {
    with_inner(handle, |inner| match inner.engine.tablet_size() {
        Some((tw, th)) => {
            if !w.is_null() {
                *w = tw;
            }
            if !h.is_null() {
                *h = th;
            }
            true
        }
        None => false,
    })
    .unwrap_or(false)
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_swap_axis(handle: *mut InkStylus, swap: bool) {
    let _ = with_inner(handle, |inner| {
        inner.engine.set_swap_axis(swap);
    });
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_keep_proportions(handle: *mut InkStylus, keep: bool) {
    let _ = with_inner(handle, |inner| {
        inner.engine.set_keep_proportions(keep);
    });
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_pen_button(handle: *mut InkStylus, function: c_int) {
    let _ = with_inner(handle, |inner| {
        inner.engine.set_pen_button(PenButton::from_i32(function));
    });
}

/// `points` is 4 pairs of (x, y) doubles, matching `PressureCurve`.
#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_pressure_curve(
    handle: *mut InkStylus,
    points: *const f64,
    count: usize,
) {
    if points.is_null() || count != POINT_COUNT * 2 {
        return;
    }
    let vals = std::slice::from_raw_parts(points, POINT_COUNT * 2);
    let curve = PressureCurve::new(std::array::from_fn(|i| Point {
        x: vals[i * 2],
        y: vals[i * 2 + 1],
    }));
    let _ = with_inner(handle, |inner| {
        inner.engine.set_pressure_curve(curve);
    });
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_current_pressure(handle: *mut InkStylus) -> f32 {
    with_inner(handle, |inner| inner.engine.current_pressure()).unwrap_or(0.0)
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_reset_decoder(handle: *mut InkStylus) {
    let _ = with_inner(handle, |inner| {
        inner.decoder.reset();
    });
}

/// Wi-Fi handshake v2 helpers for parity tests with Qt's HMAC implementation.
#[no_mangle]
pub unsafe extern "C" fn ink_pc_proof(
    password: *const c_char,
    tablet_nonce: *const u8,
    pc_nonce: *const u8,
    out_mac: *mut u8,
) -> c_int {
    if password.is_null() || tablet_nonce.is_null() || pc_nonce.is_null() || out_mac.is_null() {
        return -1;
    }
    let Ok(password) = std::ffi::CStr::from_ptr(password).to_str() else {
        return -1;
    };
    let t = std::slice::from_raw_parts(tablet_nonce, NONCE_SIZE);
    let p = std::slice::from_raw_parts(pc_nonce, NONCE_SIZE);
    let mac = pc_proof(password, t, p);
    std::ptr::copy_nonoverlapping(mac.as_ptr(), out_mac, MAC_SIZE);
    0
}

#[no_mangle]
pub unsafe extern "C" fn ink_tablet_proof(
    password: *const c_char,
    tablet_nonce: *const u8,
    pc_nonce: *const u8,
    out_mac: *mut u8,
) -> c_int {
    if password.is_null() || tablet_nonce.is_null() || pc_nonce.is_null() || out_mac.is_null() {
        return -1;
    }
    let Ok(password) = std::ffi::CStr::from_ptr(password).to_str() else {
        return -1;
    };
    let t = std::slice::from_raw_parts(tablet_nonce, NONCE_SIZE);
    let p = std::slice::from_raw_parts(pc_nonce, NONCE_SIZE);
    let mac = tablet_proof(password, t, p);
    std::ptr::copy_nonoverlapping(mac.as_ptr(), out_mac, MAC_SIZE);
    0
}

#[no_mangle]
pub extern "C" fn ink_packet_size() -> c_int {
    crate::wire::PACKET_SIZE as c_int
}

#[no_mangle]
pub unsafe extern "C" fn ink_version_string() -> *const c_char {
    b"0.1.0\0".as_ptr() as *const c_char
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::PenPacket;

    #[test]
    fn concurrent_ffi_calls_are_serialized() {
        let handle = ink_stylus_new();
        let addr = handle as usize;
        let packet = PenPacket {
            tool_type: 2,
            action: 2,
            x: 100,
            y: 200,
            pressure: 2048,
            tilt_x: 10,
            tilt_y: -10,
        }
        .to_bytes();

        let mut threads = Vec::new();
        for t in 0..4i32 {
            let packet = packet;
            threads.push(std::thread::spawn(move || {
                let h = addr as *mut InkStylus;
                for i in 0..2000i32 {
                    unsafe {
                        match (t + i) % 4 {
                            0 => {
                                ink_stylus_feed(h, packet.as_ptr(), packet.len());
                            }
                            1 => ink_stylus_watchdog_tick(h),
                            2 => ink_stylus_set_keep_proportions(h, i % 2 == 0),
                            _ => ink_stylus_note_stream_alive(h),
                        }
                    }
                }
            }));
        }
        for thread in threads {
            thread.join().unwrap();
        }
        unsafe { ink_stylus_free(handle) };
    }
}
