//! C ABI for the Qt/C++20 desktop client. Generate a header with cbindgen or
//! use the checked-in `stylusbridge-desktop/inkbridge.h`.

use std::ffi::{c_char, c_int, c_void};
use std::ptr;
use std::sync::{Mutex, MutexGuard};

use crate::crypto::{pc_proof, tablet_proof, MAC_SIZE, NONCE_SIZE};
use crate::geometry::Rect;
use crate::pressure::{Point, PressureCurve, POINT_COUNT};
use crate::stylus::{PenButton, PenSample, StylusEngine};
use crate::uinput::{Frame, UinputWriter};
use crate::wire::{Decoded, PacketDecoder};

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct InkPenSample {
    pub x: i32,
    pub y: i32,
    pub pressure: f32,
    pub tilt_x: i32,
    pub tilt_y: i32,
    pub tool: u8,
    pub touching: u8,
    pub button_pressed: u8,
    pub hovering: u8,
    pub timestamp_ns: u64,
}

impl From<PenSample> for InkPenSample {
    fn from(s: PenSample) -> Self {
        Self {
            x: s.x,
            y: s.y,
            pressure: s.pressure,
            tilt_x: s.tilt_x,
            tilt_y: s.tilt_y,
            tool: s.tool,
            touching: u8::from(s.touching),
            button_pressed: u8::from(s.button_pressed),
            hovering: u8::from(s.hovering),
            timestamp_ns: s.timestamp_ns,
        }
    }
}

pub type InkPenSampleCb = Option<unsafe extern "C" fn(ctx: *mut c_void, sample: *const InkPenSample)>;

struct CanvasSink {
    cb: unsafe extern "C" fn(ctx: *mut c_void, sample: *const InkPenSample),
    ctx: usize,
}

struct Inner {
    engine: StylusEngine,
    writer: UinputWriter,
    decoder: PacketDecoder,
    canvas_sink: Option<CanvasSink>,
    uinput_enabled: bool,
}

fn emit_sample(sink: &Option<CanvasSink>, sample: Option<PenSample>) {
    let (Some(sink), Some(sample)) = (sink, sample) else {
        return;
    };
    let out = InkPenSample::from(sample);
    unsafe { (sink.cb)(sink.ctx as *mut c_void, &out as *const InkPenSample) };
}

pub struct InkStylus {
    inner: Mutex<Inner>,
}

impl Inner {
    fn flush(&self, frame: Option<Frame>) -> c_int {
        let Some(frame) = frame else {
            return 0;
        };
        if !self.uinput_enabled {
            return 0;
        }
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
                canvas_sink: None,
                uinput_enabled: true,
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
        let frame = inner.engine.release_pen();
        if frame.is_some() {
            emit_sample(&inner.canvas_sink, inner.engine.last_sample());
        }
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
            canvas_sink,
            uinput_enabled,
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
                    emit_sample(canvas_sink, engine.last_sample());
                    if *uinput_enabled && writer.write_frame(frame.as_slice()).is_err() {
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
        if frame.is_some() {
            emit_sample(&inner.canvas_sink, inner.engine.last_sample());
        }
        let _ = inner.flush(frame);
    });
}

#[no_mangle]
pub unsafe extern "C" fn ink_stylus_watchdog_tick(handle: *mut InkStylus) {
    let _ = with_inner(handle, |inner| {
        let frame = inner.engine.watchdog_tick();
        if frame.is_some() {
            emit_sample(&inner.canvas_sink, inner.engine.last_sample());
        }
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

/// Registers the per-sample canvas callback. Pass null `cb` to unregister; a
/// null handle is a no-op. The callback runs while the handle lock is held and
/// must not block or call back into the core.
#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_canvas_sink(
    handle: *mut InkStylus,
    cb: InkPenSampleCb,
    ctx: *mut c_void,
) {
    let _ = with_inner(handle, |inner| {
        inner.canvas_sink = cb.map(|cb| CanvasSink {
            cb,
            ctx: ctx as usize,
        });
    });
}

/// Enables or disables writes to `/dev/uinput`. When disabled (Canvas mode),
/// pen events only go to the registered canvas sink; state still advances and
/// the virtual tablet receives a lift before suppression starts.
#[no_mangle]
pub unsafe extern "C" fn ink_stylus_set_uinput_enabled(handle: *mut InkStylus, enabled: bool) {
    let _ = with_inner(handle, |inner| {
        if !enabled && inner.uinput_enabled {
            let frame = inner.engine.release_pen();
            let _ = inner.flush(frame);
        }
        inner.uinput_enabled = enabled;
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

    #[test]
    fn ink_pen_sample_layout_is_32_bytes() {
        assert_eq!(std::mem::size_of::<InkPenSample>(), 32);
        assert_eq!(std::mem::offset_of!(InkPenSample, timestamp_ns), 24);
    }

    unsafe extern "C" fn collect_sample(ctx: *mut c_void, sample: *const InkPenSample) {
        unsafe {
            let out = &mut *(ctx as *mut Vec<InkPenSample>);
            out.push(*sample);
        }
    }

    #[test]
    fn canvas_sink_receives_mapped_sample_values() {
        let handle = ink_stylus_new();
        unsafe {
            let mut inner = (*handle).inner.lock().unwrap();
            inner.engine.set_ready(true);
            inner.engine.set_target_screen(Rect { x: 0, y: 0, width: 1920, height: 1080 });
            inner.engine.set_total_desktop(Rect { x: 0, y: 0, width: 1920, height: 1080 });
            inner.engine.set_input_resolution(32767, 32767);
            drop(inner);

            let mut samples: Vec<InkPenSample> = Vec::new();
            ink_stylus_set_canvas_sink(
                handle,
                Some(collect_sample),
                &mut samples as *mut Vec<InkPenSample> as *mut c_void,
            );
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
            ink_stylus_feed(handle, packet.as_ptr(), packet.len());
            assert_eq!(samples.len(), 1);
            let s = samples[0];
            let expected_x = (100.0 / 32767.0 * 65535.0) as i32;
            let expected_y = (200.0 / 32767.0 * 65535.0) as i32;
            assert_eq!(s.x, expected_x);
            assert_eq!(s.y, expected_y);
            let expected_p = crate::pressure::PressureLut::from_curve(&PressureCurve::linear())
                .evaluate_float(0.5) as f32
                / 65535.0;
            assert!((s.pressure - expected_p).abs() < 1e-6);
            assert_eq!(s.tilt_x, 10);
            assert_eq!(s.tilt_y, -10);
            assert_eq!(s.tool, 1);
            assert_eq!(s.touching, 1);
            assert_eq!(s.button_pressed, 0);
            assert!(s.timestamp_ns > 0);

            // Release lifts the canvas even without another wire event.
            ink_stylus_release_pen(handle);
            assert_eq!(samples.len(), 2);
            assert_eq!(samples[1].touching, 0);
            assert_eq!(samples[1].pressure, 0.0);

            // Unregistering stops delivery.
            ink_stylus_set_canvas_sink(handle, None, ptr::null_mut());
            ink_stylus_feed(handle, packet.as_ptr(), packet.len());
            assert_eq!(samples.len(), 2);

            // Repeated register is idempotent; null handle is safe.
            ink_stylus_set_canvas_sink(
                handle,
                Some(collect_sample),
                &mut samples as *mut Vec<InkPenSample> as *mut c_void,
            );
            ink_stylus_set_canvas_sink(
                handle,
                Some(collect_sample),
                &mut samples as *mut Vec<InkPenSample> as *mut c_void,
            );
            ink_stylus_feed(handle, packet.as_ptr(), packet.len());
            assert_eq!(samples.len(), 3);
            ink_stylus_set_canvas_sink(ptr::null_mut(), Some(collect_sample), ptr::null_mut());
        }
        unsafe { ink_stylus_free(handle) };
    }

    unsafe extern "C" fn count_sample(ctx: *mut c_void, _sample: *const InkPenSample) {
        unsafe {
            (*(ctx as *const std::sync::atomic::AtomicUsize))
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    #[test]
    fn canvas_only_mode_skips_uinput_writes() {
        let handle = ink_stylus_new();
        let mut samples: Vec<InkPenSample> = Vec::new();
        unsafe {
            (*handle).inner.lock().unwrap().engine.set_ready(true);
            ink_stylus_set_uinput_enabled(handle, false);
            ink_stylus_set_canvas_sink(
                handle,
                Some(collect_sample),
                &mut samples as *mut Vec<InkPenSample> as *mut c_void,
            );
            let packet = PenPacket {
                tool_type: 2,
                action: 2,
                x: 100,
                y: 200,
                pressure: 2048,
                tilt_x: 0,
                tilt_y: 0,
            }
            .to_bytes();
            // With uinput suppressed, feed succeeds without touching the
            // (uninitialized) writer and still delivers the canvas sample.
            let rc = ink_stylus_feed(handle, packet.as_ptr(), packet.len());
            assert_eq!(rc, 1);
            assert_eq!(samples.len(), 1);
            assert_eq!(samples[0].touching, 1);

            ink_stylus_release_pen(handle);
            assert_eq!(samples.len(), 2);
            assert_eq!(samples[1].touching, 0);

            ink_stylus_set_canvas_sink(handle, None, ptr::null_mut());
            ink_stylus_set_uinput_enabled(handle, true);
            ink_stylus_free(handle);
        }
    }

    #[test]
    fn canvas_sink_registration_is_serialized_with_feed() {
        let handle = ink_stylus_new();
        unsafe {
            (*handle).inner.lock().unwrap().engine.set_ready(true);
        }
        let addr = handle as usize;
        let count = std::sync::atomic::AtomicUsize::new(0);
        let ctx = &count as *const std::sync::atomic::AtomicUsize as usize;
        let packet = PenPacket {
            tool_type: 2,
            action: 2,
            x: 500,
            y: 600,
            pressure: 2048,
            tilt_x: 0,
            tilt_y: 0,
        }
        .to_bytes();

        unsafe {
            ink_stylus_set_canvas_sink(handle, Some(count_sample), ctx as *mut c_void);
            ink_stylus_feed(handle, packet.as_ptr(), packet.len());
        }
        assert!(count.load(std::sync::atomic::Ordering::Relaxed) > 0);

        let mut threads = Vec::new();
        for t in 0..4i32 {
            let packet = packet;
            threads.push(std::thread::spawn(move || {
                let h = addr as *mut InkStylus;
                for i in 0..1000 {
                    unsafe {
                        match (t + i) % 4 {
                            0 => {
                                ink_stylus_feed(h, packet.as_ptr(), packet.len());
                            }
                            1 => ink_stylus_watchdog_tick(h),
                            2 => ink_stylus_set_canvas_sink(
                                h,
                                Some(count_sample),
                                ctx as *mut c_void,
                            ),
                            _ => ink_stylus_set_canvas_sink(h, None, ptr::null_mut()),
                        }
                    }
                }
            }));
        }
        for thread in threads {
            thread.join().unwrap();
        }
        assert!(count.load(std::sync::atomic::Ordering::Relaxed) > 0);
        unsafe {
            ink_stylus_set_canvas_sink(handle, None, ptr::null_mut());
            ink_stylus_free(handle);
        }
    }
}
