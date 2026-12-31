//! C ABI for the Qt/C++20 desktop client. Generate a header with cbindgen or
//! use the checked-in `stylusbridge-desktop/inkbridge.h`.

use std::ffi::{c_char, c_int};
use std::ptr;

use crate::crypto::{pc_proof, tablet_proof, MAC_SIZE, NONCE_SIZE};
use crate::geometry::Rect;
use crate::pressure::{Point, PressureCurve, POINT_COUNT};
use crate::stylus::{PenButton, StylusEngine};
use crate::uinput::UinputWriter;
use crate::wire::{Decoded, PacketDecoder};

pub struct InkStylus {
    engine: StylusEngine,
    writer: UinputWriter,
    decoder: PacketDecoder,
}

impl InkStylus {
    fn new() -> Self {
        let engine = StylusEngine::new();
        engine.start_watchdog();
        Self {
            engine,
            writer: UinputWriter::new(),
            decoder: PacketDecoder::new(),
        }
    }

    fn flush(&self, frame: Option<crate::uinput::Frame>) -> c_int {
        let Some(frame) = frame else {
            return 0;
        };
        match self.writer.write_frame(frame.as_slice()) {
            Ok(()) => 1,
            Err(_) => -1,
        }
    }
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
    let s = &mut *handle;
    let name = if name.is_null() {
        "pen-emu".to_string()
    } else {
        std::ffi::CStr::from_ptr(name).to_string_lossy().into_owned()
    };
    let res = s.writer.init(&name);
    let code = copy_error(res, err_buf, err_len);
    if code == 0 {
        s.engine.set_ready(true);
    }
    code
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_destroy_uinput(handle: *mut InkStylus) {
    if !handle.is_null() {
        let s = &mut *handle;
        s.writer.destroy();
        s.engine.set_ready(false);
        s.engine.release_pen();
    }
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
    if handle.is_null() || data.is_null() || len == 0 {
        return 0;
    }
    let InkStylus {
        engine,
        writer,
        decoder,
    } = &mut *handle;
    let bytes = std::slice::from_raw_parts(data, len);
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
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_note_stream_alive(handle: *mut InkStylus) {
    if !handle.is_null() {
        (*handle).engine.note_stream_alive();
    }
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_release_pen(handle: *mut InkStylus) {
    if !handle.is_null() {
        let s = &mut *handle;
        let frame = s.engine.release_pen();
        let _ = s.flush(frame);
    }
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_watchdog_tick(handle: *mut InkStylus) {
    if !handle.is_null() {
        let s = &mut *handle;
        let frame = s.engine.watchdog_tick();
        let _ = s.flush(frame);
    }
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_target_screen(
    handle: *mut InkStylus,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) {
    if !handle.is_null() {
        (*handle).engine.set_target_screen(Rect { x, y, width: w, height: h });
    }
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_total_geometry(
    handle: *mut InkStylus,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) {
    if !handle.is_null() {
        (*handle).engine.set_total_desktop(Rect { x, y, width: w, height: h });
    }
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_input_resolution(handle: *mut InkStylus, w: i32, h: i32) {
    if !handle.is_null() {
        (*handle).engine.set_input_resolution(w, h);
    }
}

/// Returns 1 if the size is new (and `tabletSizeChanged` should be emitted).
#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_tablet_size(
    handle: *mut InkStylus,
    w: i32,
    h: i32,
) -> c_int {
    if handle.is_null() {
        return 0;
    }
    i32::from((*handle).engine.set_tablet_size(w, h))
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_tablet_size(
    handle: *mut InkStylus,
    w: *mut i32,
    h: *mut i32,
) -> bool {
    if handle.is_null() {
        return false;
    }
    match (*handle).engine.tablet_size() {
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
    }
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_swap_axis(handle: *mut InkStylus, swap: bool) {
    if !handle.is_null() {
        (*handle).engine.set_swap_axis(swap);
    }
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_keep_proportions(handle: *mut InkStylus, keep: bool) {
    if !handle.is_null() {
        (*handle).engine.set_keep_proportions(keep);
    }
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_pen_button(handle: *mut InkStylus, function: c_int) {
    if !handle.is_null() {
        (*handle).engine.set_pen_button(PenButton::from_i32(function));
    }
}

/// `points` is 4 pairs of (x, y) doubles, matching `PressureCurve`.
#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_pressure_curve(
    handle: *mut InkStylus,
    points: *const f64,
    count: usize,
) {
    if handle.is_null() || points.is_null() || count != POINT_COUNT * 2 {
        return;
    }
    let vals = std::slice::from_raw_parts(points, POINT_COUNT * 2);
    let curve = PressureCurve::new(std::array::from_fn(|i| Point {
        x: vals[i * 2],
        y: vals[i * 2 + 1],
    }));
    (*handle).engine.set_pressure_curve(curve);
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_current_pressure(handle: *mut InkStylus) -> f32 {
    if handle.is_null() {
        0.0
    } else {
        (*handle).engine.current_pressure()
    }
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_reset_decoder(handle: *mut InkStylus) {
    if !handle.is_null() {
        (*handle).decoder.reset();
    }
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

